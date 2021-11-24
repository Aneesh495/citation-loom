type Head = { generation: number; revocation_epoch: number };
type Span = { field: string; excerpt: string; start: number; end: number };
type Hit = {
  id: string; title: string; authors: string[]; venue: string | null; year: number | null;
  kind: string; sources: string[]; evidence: Span[]; open_access: boolean; retracted: boolean;
  incoming: number; versions: number; lexical_score: number; citation_bonus: number; recency_bonus: number;
  retraction_penalty: number;
};
type SearchResult = {
  head: Head; as_of: string | null; hits: Hit[]; total: number; offset: number;
  suggestions: Record<string, string[]>; expansions: Record<string, string[]>;
};
type Stats = { works: number; records: number; by_subject: Record<string,number>; by_source: Record<string,number> };
type Receipt = {
  provider: string; source: string; effective_at: string | null; observed_at: string; date_basis: string; raw_sha256: string;
};
type OpenAccess = { landing: string; pdf: string | null; license: string | null };
type Paper = {
  title: string; venue: string | null; published: string | null; published_year: number | null;
  authors: { name: string }[]; kind: string; text: { text: string; source: string; license: string; kind: string } | null;
};
type Edge = { from: string; to: string; kind: string; source_records: string[]; resolved: boolean; target_url: string | null };
type Detail = {
  work: { id: string; members: { key: string; record: Paper; receipt: Receipt }[] };
  revisions: {key: string; generation: number; title: string | null; receipt: Receipt}[];
  edges: Edge[]; access: OpenAccess | null; canonical_url: string | null; bibtex: string;
};

const $ = <T extends HTMLElement>(id: string): T => {
  const element = document.getElementById(id);
  if (!element) throw new Error(`Missing control ${id}`);
  return element as T;
};

function make<K extends keyof HTMLElementTagNameMap>(tag: K, name = "", text = ""): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  if (name) element.className = name;
  if (text) element.textContent = text;
  return element;
}

function button(label: string, className: string, fn: () => void): HTMLButtonElement {
  const element = make("button",className,label);
  element.type = "button";
  element.addEventListener("click",fn);
  return element;
}

function link(label: string, target: string | null): HTMLAnchorElement | null {
  if (!target) return null;
  let url: URL;
  try { url = new URL(target); } catch { return null; }
  if (url.protocol !== "https:" || url.username || url.password) return null;
  const a = make("a","",label);
  a.href = url.href;
  a.target = "_blank";
  a.rel = "noopener noreferrer";
  return a;
}

function mount(parent: HTMLElement, child: HTMLElement | null): void {
  if (child) parent.append(child);
}

const providers: Record<string,string> = { crossref:"Crossref", openalex:"OpenAlex", arxiv:"arXiv", pmc:"PubMed Central", litsearch:"LitSearch", synthetic:"Synthetic fixture" };
const query = $<HTMLInputElement>("query");
const searchMode = $<HTMLSelectElement>("search-mode");
const asOf = $<HTMLInputElement>("as-of");
const subject = $<HTMLSelectElement>("subject");
const source = $<HTMLSelectElement>("source");
const openOnly = $<HTMLInputElement>("open-only");
const rank = $<HTMLSelectElement>("rank");
const resultList = $("results");
const inspector = $("inspector");
const statusText = $("status");
const storageKey = "citation-loom.reading-list.v1";
const pageSize = 12;
const maxSaved = 100;
let saved = new Set<string>();
let searchResponse: SearchResult | null = null;
let activeQuery = "";
let selected: string | null = null;
let searchAbort: AbortController | null = null;
let inspectAbort: AbortController | null = null;
let libraryAbort: AbortController | null = null;
let libraryOpen = false;

try {
  const data: unknown = JSON.parse(localStorage.getItem(storageKey) ?? "[]");
  if (Array.isArray(data)) {
    saved = new Set(data.filter((id): id is string => typeof id === "string" && id.length <= 250).slice(0,maxSaved));
  }
} catch { /* Storage may be disabled in this browser. */ }

class ApiFailure extends Error {
  constructor(message: string, readonly status: number) { super(message); }
}

async function request(url: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(url,{ cache:"no-store",credentials:"same-origin",...init });
  if (!response.ok) {
    let message = `Request failed (${response.status})`;
    if (response.headers.get("content-type")?.includes("application/json")) {
      const info = await response.json() as {message?: string};
      message = info.message || message;
    } else {
      message = (await response.text()) || message;
    }
    throw new ApiFailure(message,response.status);
  }
  return response;
}

async function data<T>(path: string, args: URLSearchParams, signal?: AbortSignal): Promise<T> {
  return await (await request(`${path}?${args}`,{signal})).json() as T;
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function notice(id: string, content: string): void {
  const n = $(id);
  n.textContent = content;
  n.hidden = !content;
}

function pinned(): URLSearchParams {
  const args = new URLSearchParams();
  if (searchResponse) {
    args.set("generation",String(searchResponse.head.generation));
    args.set("epoch",String(searchResponse.head.revocation_epoch));
    if (searchResponse.as_of) args.set("as_of",searchResponse.as_of);
  }
  return args;
}

function resetInspector(): void {
  inspectAbort?.abort();
  selected = null;
  const empty = make("div","inspector-empty");
  empty.append(make("div","inspect-icon","↗"),make("h2","","Paper details"),
               make("p","","Open a result to inspect matches, source receipts, and citation links."));
  empty.querySelector("h2")!.id = "inspector-title";
  inspector.replaceChildren(empty);
}

function refreshSaveButtons(): void {
  $("saved-count").textContent = String(saved.size);
  for (const b of document.querySelectorAll<HTMLButtonElement>("button[data-saved-id]")) {
    const value = saved.has(b.dataset.savedId!);
    b.setAttribute("aria-pressed",String(value));
    b.textContent = value ? "Saved" : "Save";
    b.disabled = !value && saved.size >= maxSaved;
  }
}

function toggleSaved(id: string): void {
  if (saved.has(id)) saved.delete(id);
  else if (saved.size < maxSaved) saved.add(id);
  try { localStorage.setItem(storageKey,JSON.stringify([...saved])); } catch { /* In-memory list remains usable. */ }
  refreshSaveButtons();
}

function saveButton(id: string): HTMLButtonElement {
  const element = button("Save","save-button",() => toggleSaved(id));
  element.dataset.savedId = id;
  return element;
}

function highlight(span: Span): HTMLElement {
  const line = make("p","excerpt");
  const bytes = new TextEncoder().encode(span.excerpt);
  const decoder = new TextDecoder();
  line.append(
    decoder.decode(bytes.slice(0,span.start)),
    make("mark","",decoder.decode(bytes.slice(span.start,span.end))),
    decoder.decode(bytes.slice(span.end)),
  );
  return line;
}

function paperCard(hit: Hit): HTMLElement {
  const card = make("article","paper");
  card.dataset.workId = hit.id;
  const header = make("div","paper-line");
  const title = make("h3");
  title.append(button(hit.title,"paper-link",() => { void inspect(hit.id,true); }));
  header.append(title,saveButton(hit.id));
  const names = hit.authors.slice(0,4).join(", ") + (hit.authors.length > 4 ? " et al." : "");
  const meta = [names,hit.venue,hit.year].filter(Boolean).join(" · ");
  card.append(header,make("p","paper-meta",meta || "Bibliographic details unavailable"));
  const span = hit.evidence.find(e => e.field === "text") || hit.evidence[0];
  if (span) card.append(highlight(span));
  const tags = make("div","paper-tags");
  for (const name of hit.sources) tags.append(make("span","tag",providers[name] ?? name));
  if (hit.open_access) tags.append(make("span","tag open","Open access"));
  if (hit.kind === "correction") tags.append(make("span","tag warning","Correction"));
  if (hit.kind === "preprint") tags.append(make("span","tag","Preprint"));
  if (hit.retracted) tags.append(make("span","tag warning","Retracted"));
  if (hit.incoming) tags.append(make("span","tag",`${hit.incoming} citing in this view`));
  card.append(tags);
  return card;
}

async function getStats(): Promise<void> {
  try {
    const stats = await data<Stats>("/api/stats",new URLSearchParams());
    for (const key of Object.keys(stats.by_subject)) {
      subject.add(new Option(key === "unknown" ? "Unknown" : key.replace(/(^|-)\p{L}/gu,x => x.replace("-"," ").toUpperCase()),key));
    }
    for (const key of Object.keys(stats.by_source)) source.add(new Option(providers[key] ?? key,key));
    const n = make("strong","",`${stats.works.toLocaleString()} works`);
    $("collection").replaceChildren(n,make("span","",`${stats.records.toLocaleString()} source records`));
  } catch (error) {
    $("collection").textContent = errorText(error);
  }
}

function renderSearch(result: SearchResult): void {
  const date = result.as_of ? ` · As of ${result.as_of}` : " · Current records";
  statusText.textContent = `${result.total.toLocaleString()} ${result.total === 1 ? "paper" : "papers"}${date}`;
  resultList.replaceChildren(...result.hits.map(paperCard));
  if (!result.hits.length) resultList.append(make("p","empty","No papers match this search."));
  const hints = $("suggestions");
  hints.replaceChildren();
  for (const [term,values] of Object.entries(result.suggestions)) {
    const line = make("div","",`Spelling suggestions for “${term}”`);
    for (const value of values) line.append(button(value,"",() => {
      query.value = query.value.split(/\s+/).map(w => w.toLowerCase() === term ? value : w).join(" ");
      void search(0);
    }));
    hints.append(line);
  }
  for (const [term,values] of Object.entries(result.expansions)) {
    hints.append(make("div","",`Expanded “${term}” to ${values.join(", ")}`));
  }
  hints.hidden = hints.childElementCount === 0;
  $("pager").hidden = result.total <= pageSize;
  $<HTMLButtonElement>("previous").disabled = result.offset === 0;
  $<HTMLButtonElement>("next").disabled = result.offset + pageSize >= result.total || result.offset + pageSize > 10_000;
  $("page-count").textContent = `${result.offset + 1}–${result.offset + result.hits.length} of ${result.total}`;
  refreshSaveButtons();
}

async function search(offset: number, preserveSnapshot = false): Promise<void> {
  switchTab(false);
  searchAbort?.abort();
  const controller = new AbortController();
  searchAbort = controller;
  const args = preserveSnapshot ? pinned() : new URLSearchParams();
  if (asOf.value) args.set("as_of",asOf.value);
  resetInspector();
  statusText.textContent = "Searching…";
  resultList.setAttribute("aria-busy","true");
  notice("error","");
  notice("suggestions","");
  activeQuery = query.value.trim();
  const parts: string[] = [];
  if (subject.value) parts.push(`subject:"${subject.value.replaceAll('"',"")}"`);
  if (source.value) parts.push(`source:${source.value}`);
  if (openOnly.checked) parts.push("oa:true");
  if (searchMode.value === "natural") {
    args.set("q",activeQuery);
    args.set("natural","true");
    args.set("filters",parts.join(" "));
  } else {
    args.set("q",[activeQuery,...parts].filter(Boolean).join(" "));
  }
  args.set("rank",rank.value);
  args.set("limit",String(pageSize));
  args.set("offset",String(offset));
  try {
    const response = await data<SearchResult>("/api/search",args,controller.signal);
    if (controller.signal.aborted) return;
    searchResponse = response;
    renderSearch(response);
  } catch (error) {
    if (controller.signal.aborted) return;
    searchResponse = null;
    statusText.textContent = "Search unavailable";
    resultList.replaceChildren();
    $("pager").hidden = true;
    notice("error",errorText(error));
  } finally {
    if (!controller.signal.aborted) resultList.setAttribute("aria-busy","false");
  }
}

function download(data: Blob, name: string): void {
  const url = URL.createObjectURL(data);
  const a = make("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url),1_000);
}

function appendSection(parent: HTMLElement, title: string): HTMLElement {
  const section = make("section");
  section.append(make("h3","",title));
  parent.append(section);
  return section;
}

function edgeLabel(edge: Edge, id: string): string {
  const outgoing = edge.from === id;
  switch (edge.kind) {
    case "cites": return outgoing ? "Cites" : "Cited by";
    case "corrects": return outgoing ? "Corrects" : "Corrected by";
    case "retracts": return outgoing ? "Retracts" : "Retracted by";
    case "preprint_of": return outgoing ? "Preprint of" : "Has preprint";
    default: return outgoing ? "Replaces" : "Replaced by";
  }
}

function renderDetail(detail: Detail, hit?: Hit): void {
  const paper = detail.work.members[0].record;
  const head = make("div","inspector-top");
  const title = make("h2","detail-title",paper.title);
  title.id = "inspector-title";
  title.tabIndex = -1;
  head.append(title,button("Close","text-button",() => {
    resetInspector();
    resultList.querySelector(".selected")?.classList.remove("selected");
  }));
  inspector.replaceChildren(head);
  const authors = paper.authors.slice(0,5).map(a => a.name).join(", ") + (paper.authors.length > 5 ? " et al." : "");
  inspector.append(make("p","detail-meta",[authors,paper.venue,paper.published ?? paper.published_year].filter(Boolean).join(" · ")));
  const actions = make("div","detail-actions");
  actions.append(saveButton(detail.work.id),button("BibTeX","",() => {
    download(new Blob([detail.bibtex],{type:"text/plain;charset=utf-8"}),"citation.bib");
  }));
  mount(actions,link(detail.access ? "Open access ↗" : "Paper record ↗",detail.access?.landing ?? detail.canonical_url));
  mount(actions,link("Versioned PDF ↗",detail.access?.pdf ?? null));
  inspector.append(actions);
  if (hit?.evidence.length) {
    const evidence = appendSection(inspector,"Why it matched");
    for (const span of hit.evidence) {
      evidence.append(make("p","detail-meta",span.field === "text" ? "Licensed text" : span.field),highlight(span));
    }
    evidence.append(make("p","detail-meta",
      `Lexical ${hit.lexical_score.toFixed(3)} · citations +${hit.citation_bonus.toFixed(3)} · time +${hit.recency_bonus.toFixed(3)}${hit.retraction_penalty ? ` · retraction −${hit.retraction_penalty.toFixed(3)}` : ""}`));
  }
  const versions = appendSection(inspector,"Versions and source receipts");
  for (const m of detail.work.members) {
    const card = make("details","source-card");
    card.append(make("summary","",`${providers[m.receipt.provider] ?? m.receipt.provider} · ${m.receipt.effective_at ?? "date unknown"}`),
      make("p","",m.key),
      make("p","detail-meta",`Observed ${m.receipt.observed_at} · ${m.receipt.date_basis.replaceAll("_"," ")}`),
      make("code","",m.receipt.raw_sha256));
    mount(card,link("View source ↗",m.receipt.source));
    const revisions = detail.revisions.filter(revision => revision.key === m.key);
    if (revisions.length > 1) {
      const history = make("details","source-card");
      history.append(make("summary","",`${revisions.length} ledger revisions`));
      for (const revision of revisions) {
        const day = revision.receipt.effective_at ?? "Unknown date";
        history.append(make("p","",`${day} · ${revision.title ?? "Deleted"}`));
        history.append(make("code","",revision.receipt.raw_sha256));
      }
      card.append(history);
    }
    if (m.record.text) {
      const licensed = make("details","source-card");
      licensed.append(make("summary","",`Read ${m.record.text.kind.replaceAll("_"," ")}`),make("p","",m.record.text.text),
        make("p","detail-meta",`License · ${m.record.text.license}`));
      mount(licensed,link("Text source ↗",m.record.text.source));
      card.append(licensed);
    }
    versions.append(card);
  }
  const graph = appendSection(inspector,"Citation trail");
  if (detail.edges.length) {
    const list = make("ul","edge-list");
    for (const e of detail.edges.slice(0,35)) {
      const other = e.from === detail.work.id ? e.to : e.from;
      const line = make("li","",`${edgeLabel(e,detail.work.id)} `);
      if (e.resolved) line.append(button(other,"text-button",() => { void inspect(other,false); }));
      else line.append(link(other,e.target_url) ?? make("span","detail-meta",other));
      line.title = e.source_records.join(", ");
      list.append(line);
    }
    graph.append(list);
    if (detail.edges.length > 35) graph.append(make("p","detail-meta",`Showing 35 of ${detail.edges.length} returned edges`));
  } else {
    graph.append(make("p","detail-meta","No citation edges in this view."));
  }
  refreshSaveButtons();
}

async function inspect(id: string, focus: boolean): Promise<void> {
  inspectAbort?.abort();
  const controller = new AbortController();
  inspectAbort = controller;
  selected = id;
  for (const card of resultList.querySelectorAll<HTMLElement>("[data-work-id]")) {
    card.classList.toggle("selected",card.dataset.workId === id);
  }
  const params = pinned();
  params.set("id",id);
  inspector.setAttribute("aria-busy","true");
  try {
    const result = await data<Detail>("/api/work",params,controller.signal);
    if (controller.signal.aborted || selected !== id) return;
    renderDetail(result,searchResponse?.hits.find(h => h.id === id));
    if (focus) $("inspector-title").focus({preventScroll:window.innerWidth > 800});
  } catch (error) {
    if (!controller.signal.aborted) {
      resetInspector();
      inspector.append(make("p","notice error",errorText(error)));
    }
  } finally {
    if (inspectAbort === controller) inspector.setAttribute("aria-busy","false");
  }
}

async function readLibrary(): Promise<void> {
  libraryAbort?.abort();
  const controller = new AbortController();
  libraryAbort = controller;
  const items = $("library-items");
  items.replaceChildren();
  notice("library-error","");
  $("library-status").textContent = saved.size
    ? `${saved.size} saved · Resolves against ${searchResponse?.as_of || "the current search view"}`
    : "No papers saved";
  $<HTMLButtonElement>("export-bib").disabled = saved.size === 0;
  $<HTMLButtonElement>("export-json").disabled = saved.size === 0;
  if (!saved.size) {
    items.append(make("p","empty","Save papers from search results to build a reading list."));
    return;
  }
  for (const id of [...saved]) {
    const params = pinned();
    params.set("id",id);
    let paper: Detail | null = null;
    let failure = "";
    try {
      paper = await data<Detail>("/api/work",params,controller.signal);
    } catch (error) {
      if (controller.signal.aborted) return;
      failure = error instanceof ApiFailure && error.status === 404 ? "Unavailable in this view" : errorText(error);
    }
    if (controller.signal.aborted) return;
    const card = make("article","paper");
    const heading = make("div","paper-line");
    heading.append(make("h3","",paper?.work.members[0].record.title ?? id),button("Remove","",() => {
      toggleSaved(id);
      void readLibrary();
    }));
    card.append(heading);
    if (paper) {
      const metadata = paper.work.members[0].record;
      card.append(make("p","paper-meta",[metadata.venue,metadata.published_year,id].filter(Boolean).join(" · ")));
      mount(card,link("Open record ↗",paper.access?.landing ?? paper.canonical_url));
    } else {
      card.append(make("p","paper-meta",failure));
    }
    items.append(card);
  }
}

async function exportList(format: "json" | "bibtex"): Promise<void> {
  notice("library-error","");
  try {
    const head = searchResponse?.head;
    const response = await request("/api/export",{
      method:"POST",headers:{"Content-Type":"application/json"},
      body:JSON.stringify({ids:[...saved],format,generation:head?.generation,epoch:head?.revocation_epoch,as_of:searchResponse?.as_of || undefined}),
    });
    download(await response.blob(),format === "bibtex" ? "reading-list.bib" : "paper-set.json");
  } catch (error) {
    notice("library-error",errorText(error));
  }
}

function switchTab(open: boolean): void {
  if (open === libraryOpen) return;
  libraryOpen = open;
  $("workspace").hidden = open;
  $("library").hidden = !open;
  for (const [id,active] of [["search-tab",!open],["library-tab",open]] as const) {
    $(id).classList.toggle("active",active);
    if (active) $(id).setAttribute("aria-current","page"); else $(id).removeAttribute("aria-current");
  }
  if (open) void readLibrary(); else libraryAbort?.abort();
}

$<HTMLFormElement>("search").addEventListener("submit",event => { event.preventDefault(); void search(0); });
for (const control of [asOf,subject,source,openOnly,rank,searchMode]) control.addEventListener("change",() => { void search(0); });
for (const example of document.querySelectorAll<HTMLButtonElement>("[data-example]")) {
  example.addEventListener("click",() => { query.value = example.dataset.example ?? ""; void search(0); });
}
$("reset-filters").addEventListener("click",() => {
  searchMode.value = "structured"; asOf.value = ""; subject.value = ""; source.value = ""; openOnly.checked = false; rank.value = "hybrid";
  void search(0);
});
$("latest").addEventListener("click",() => { asOf.value = ""; void search(0); });
$("previous").addEventListener("click",() => { if (searchResponse) void search(Math.max(0,searchResponse.offset-pageSize),true); });
$("next").addEventListener("click",() => { if (searchResponse) void search(searchResponse.offset+pageSize,true); });
$("search-tab").addEventListener("click",() => switchTab(false));
$("library-tab").addEventListener("click",() => switchTab(true));
$("export-json").addEventListener("click",() => { void exportList("json"); });
$("export-bib").addEventListener("click",() => { void exportList("bibtex"); });
refreshSaveButtons();
void getStats().then(() => search(0));

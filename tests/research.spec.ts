import { expect, test } from "@playwright/test";
import { spawn, execFileSync, type ChildProcess } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { once } from "node:events";

let scratch: string;
let server: ChildProcess;
let base: string;
const original = "10.1371/journal.pone.0217592";
const correction = "10.1371/journal.pone.0224120";

test.beforeAll(async () => {
  scratch = await mkdtemp(join(tmpdir(),"citation-loom-browser-"));
  const db = join(scratch,"ledger.db");
  const bin = resolve(process.env.LOOM_BIN || "target/release/citation-loom");
  execFileSync(bin,["--db",db,"demo"]);
  execFileSync(bin,["--db",db,"index","prepare"]);
  server = spawn(bin,["--db",db,"serve","--bind","127.0.0.1:0"],{stdio:["ignore","pipe","pipe"]});
  base = await new Promise<string>((fulfill,reject) => {
    const timer = setTimeout(() => reject(new Error("Local server did not start")),5_000);
    server.once("error",reject);
    server.stdout!.on("data",chunk => {
      const address = String(chunk).match(/https?:\/\/127\.0\.0\.1:\d+/)?.[0];
      if (address) {
        clearTimeout(timer);
        fulfill(address);
      }
    });
  });
});

test.afterAll(async () => {
  if (server?.exitCode === null) {
    const done = once(server,"exit");
    server.kill();
    await done;
  }
  if (scratch) await rm(scratch,{recursive:true,force:true});
});

test("research a correction, inspect dated receipts, and export a persistent reading list",async ({page}) => {
  const errors: string[] = [];
  page.on("pageerror",error => errors.push(error.message));
  await page.goto(base);
  await page.getByRole("button",{name:"City analogues",exact:true}).click();
  await expect(page.getByRole("status").first()).toContainText("2 papers");
  const list = page.locator("#results");
  const panel = page.locator("#inspector");
  await page.getByLabel("Record date").fill("2019-10-01");
  await expect(page.getByRole("status").first()).toContainText("1 paper");
  await expect(list.getByRole("button",{name:/Correction:/})).toHaveCount(0);
  await list.getByRole("button",{name:"Understanding climate change from a global analysis of city analogues",exact:true}).click();
  await expect(panel.getByRole("heading",{name:"Citation trail"})).toBeVisible();
  await expect(panel.getByText("Corrected by")).toHaveCount(0);
  const externalCitation = panel.locator(".edge-list a").first();
  await expect(externalCitation).toHaveAttribute("href", /^https:\/\/doi\.org\//);
  await expect(externalCitation).toHaveAttribute("rel", "noopener noreferrer");
  await panel.getByText(/PubMed Central · 2019-07-10/).click();
  await expect(panel.getByText(/Observed .* published notice/)).toBeVisible();
  await expect(panel.getByRole("link",{name:/Open access/})).toHaveAttribute("href",/https:\/\//);
  await panel.getByRole("button",{name:"Save",exact:true}).click();
  await page.getByRole("button",{name:"Use current records"}).click();
  await expect(page.getByRole("status").first()).toContainText("2 papers");
  await list.getByRole("button",{name:/^Correction:/}).click();
  await expect(panel.getByText("Corrects", {exact:false}).first()).toBeVisible();
  await expect(panel.getByRole("button",{name:`doi:${original}`,exact:true}).first()).toBeVisible();
  await panel.getByRole("button",{name:"Save",exact:true}).click();
  await page.getByRole("button",{name:/Reading list/}).click();
  await expect(page.getByText(/2 saved/)).toBeVisible();
  const bibEvent = page.waitForEvent("download");
  await page.getByRole("button",{name:"Export BibTeX"}).click();
  const bib = await readFile((await (await bibEvent).path())!,"utf8");
  expect(bib).toContain(original);
  expect(bib).toContain(correction);
  const jsonEvent = page.waitForEvent("download");
  await page.getByRole("button",{name:"Export paper set"}).click();
  const paperSet = JSON.parse(await readFile((await (await jsonEvent).path())!,"utf8"));
  expect(Object.keys(paperSet.paper_set.works)).toEqual([`doi:${original}`, `doi:${correction}`]);
  expect(paperSet.sha256).toMatch(/^[0-9a-f]{64}$/);
  await page.reload();
  await page.getByRole("button",{name:/Reading list/}).click();
  await expect(page.getByText(/2 saved/)).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem("citation-loom.reading-list.v1"))).toBe(
    JSON.stringify([`doi:${original}`, `doi:${correction}`]),
  );
  expect(errors).toEqual([]);
});

test("mobile filters, invalid query, and same-origin policy",async ({page,request}) => {
  await page.setViewportSize({width:390,height:844});
  await page.goto(base);
  await page.getByRole("button",{name:"Urban heat",exact:true}).click();
  await expect(page.locator("#results article").first()).toBeVisible();
  await page.getByLabel("Source",{exact:true}).selectOption("crossref");
  await expect(page.locator("#results article").first()).toBeVisible();
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
  await page.getByRole("searchbox").fill('title:"unterminated');
  await page.getByRole("button",{name:"Search",exact:true}).last().click();
  await expect(page.getByRole("alert")).toContainText("unterminated");
  const rejected = await request.post(`${base}/api/export`,{headers:{Origin:"https://example.org"},data:{ids:[`doi:${original}`],format:"bibtex"}});
  expect(rejected.status()).toBe(403);
  const result = await request.get(`${base}/api/search?q=${encodeURIComponent(original)}`);
  expect(result.headers()["cache-control"]).toEqual("no-store");
  expect(result.headers()["referrer-policy"]).toEqual("no-referrer");
});

test("trace the Houston correction across its dated boundary",async ({page}) => {
  await page.goto(base);
  await page.getByRole("searchbox").fill('title:houston title:"heat exposure"');
  await page.getByRole("button",{name:"Search",exact:true}).last().click();
  await expect(page.getByRole("status").first()).toContainText("2 papers");
  await page.getByLabel("Record date").fill("2016-03-01");
  await expect(page.getByRole("status").first()).toContainText("1 paper");
  await page.getByRole("button",{name:"Use current records"}).click();
  await page.locator("#results").getByRole("button",{name:/^Correction: Potential Impacts/}).click();
  const panel = page.locator("#inspector");
  await expect(panel.getByRole("heading",{name:"Citation trail"})).toBeVisible();
  await expect(panel.getByText("Corrects", {exact:false})).toBeVisible();
  await expect(panel.getByRole("button",{name:"doi:10.1371/journal.pone.0148890",exact:true}).first()).toBeVisible();
});

test("natural-language discovery keeps required filters",async ({page}) => {
  await page.goto(base);
  await page.getByRole("searchbox").fill("analogues unlikelyterm");
  await page.getByRole("button",{name:"Search",exact:true}).last().click();
  await expect(page.getByRole("status").first()).toContainText("0 papers");
  await page.getByLabel("Search mode").selectOption("natural");
  await expect(page.locator("#results").getByRole("button",{name:/Understanding climate change from a global analysis of city analogues/}).first()).toBeVisible();
  await page.getByLabel("Discipline").selectOption("climate");
  await expect(page.locator("#results article").first()).toBeVisible();
  await page.getByLabel("Discipline").selectOption("chemistry");
  await expect(page.getByRole("status").first()).toContainText("0 papers");
});

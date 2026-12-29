const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const http = require('node:http');
const { chromium } = require('@playwright/test');
const files = {'/':'index.html','/index.html':'index.html','/app.js':'app.js','/style.css':'style.css','/dataset.json':'dataset.json'};
const types = {'.html':'text/html','.js':'text/javascript','.css':'text/css','.json':'application/json'};
async function main(){
  const src=process.argv[2], revision=process.argv[3];
  let server;
  let base=src;
  if (!src.startsWith('https://')) {
    server=http.createServer(async(req,res)=>{
      const name=files[new URL(req.url,'http://localhost').pathname];
      if(!name){res.writeHead(404).end();return;}
      try {res.writeHead(200,{'content-type':types[path.extname(name)]});res.end(await fs.readFile(path.join(src,name)));}catch{res.writeHead(404).end();}
    });
    await new Promise(r=>server.listen(0,'127.0.0.1',r));base='http://127.0.0.1:'+server.address().port+'/';
  }
  const browser=await chromium.launch({headless:true});
  const errors=[];
  try{
    const page=await browser.newPage({viewport:{width:1280,height:720},acceptDownloads:true});
    page.on('pageerror', e=>errors.push(e.message));
    await page.goto(base);
    await page.waitForFunction(v=>document.body.dataset.revision===v,revision,{timeout:45000});
    const get=id=>page.locator('#'+id);
    assert.equal(await get('oldCount').innerText(),'1');
    assert.equal(await get('newCount').innerText(),'2');
    assert.equal(await get('results').locator('button').count(),1);
    assert.equal(await get('edges').locator('[data-kind=corrects]').count(),0);
    assert.match(await get('detail').innerText(),/Source hash/);
    await get('current').click();
    assert.equal(await get('results').locator('button').count(),2);
    assert.ok(await get('edges').locator('[data-kind=corrects]').count()>0);
    await get('rank').selectOption('metadata');
    assert.match(await get('status').innerText(),/metadata/);
    await get('results').locator('button').filter({hasText:/correction/i}).click();
    assert.match(await get('detail').innerText(),/0224120/);
    const d=page.waitForEvent('download'); await get('json').click();const artifact=await d;
    const payload=JSON.parse(await fs.readFile(await artifact.path(),'utf8'));
    assert.equal(payload.revision,revision);
    assert.equal(payload.ranking.rank,'metadata');
    assert.equal(payload.ranking.hits.length,2);
    assert.ok(payload.trail.some(e=>e.kind==='corrects'));
    assert.ok(payload.ranking.hits.every(hit=>!('evidence' in hit)));
    for(const w of Object.values(payload.works)) for(const m of w.members) assert.ok(!('text'in m.record));
    await get('topic').selectOption('houston');
    assert.equal(await get('results').locator('button').count(),2);
    assert.match(await get('query').innerText(),/houston/);
    await get('before').click();
    assert.equal(await get('results').locator('button').count(),1);
    assert.equal(await get('edges').locator('[data-kind=corrects]').count(),0);
    const b=page.waitForEvent('download'); await get('bib').click();const bib=await b;
    assert.match(await fs.readFile(await bib.path(),'utf8'),/0148890/);
    await page.setViewportSize({width:390,height:844});
    await page.waitForFunction(()=>document.documentElement.scrollWidth<=innerWidth);
    assert.ok(await get('rank').isVisible());
    assert.deepEqual(errors,[]);
    console.log('Actual build-time native Rust data: both correction boundaries, ranking switch, member receipt, native JSON/BibTeX and mobile verified.');
  }finally{await browser.close();if(server)await new Promise(r=>server.close(r));}
}
main().catch(e=>{console.error(e);process.exit(1);});

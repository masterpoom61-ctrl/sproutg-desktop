'use strict';
// Exercise the real NSIS updater against a simulated GitHub feed. No HTTP,
// installation, app profile or release credentials are used here.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const zlib = require('node:zlib');
const {NsisUpdater} = require('electron-updater/out/NsisUpdater');
const pkg = require('../package.json');
const {updates} = require('../sproutg.config.json');
const release = path.resolve(process.argv[2] || 'dist');
const resources = path.join(release,'win-unpacked','resources');
const appUpdateConfigPath = path.join(resources,'app-update.yml');
const githubPath = '/'+updates.owner+'/'+updates.repo+'/releases';
const tag = 'v'+pkg.version;
const installer = pkg.productName+'-Setup-'+pkg.version+'.exe';
const expected = new URL(githubPath+'/download/'+tag+'/'+installer,'https://github.com').href;
const sha512 = file=>crypto.createHash('sha512').update(fs.readFileSync(file)).digest('base64');

async function check(version,dir) {
  const app = {version,name:pkg.productName,isPackaged:true,whenReady:async()=>{},
    appUpdateConfigPath,baseCachePath:dir,userDataPath:dir,onQuit:()=>{}};
  const updater = new NsisUpdater(null, app);
  updater.logger = null;
  updater.channel = updates.channel;
  updater.allowPrerelease = updates.allowPrerelease;
  updater.allowDowngrade = false;
  updater.autoDownload = false;
  updater.autoInstallOnAppQuit = false;
  updater.disableDifferentialDownload = true;
  updater.disableWebInstaller = true;
  const replies = new Map([
    [githubPath+'.atom','<feed><entry><link href="https://github.com'+githubPath+'/tag/'+tag+'"/><title>SproutG '+tag+'</title><content>Desktop</content></entry></feed>'],
    [githubPath+'/latest', JSON.stringify({tag_name:tag})],
    [githubPath+'/download/'+tag+'/latest.yml',fs.readFileSync(path.join(release,'latest.yml'),'utf8')]
  ]);
  let downloads = 0;
  updater.httpExecutor = {
    async request(options) {
      assert.equal(options.hostname,'github.com');
      const route = options.path.split('?')[0];
      assert.ok(replies.has(route),route);
      return replies.get(route);
    },
    async download(url,destination,options) {
      assert.equal(url.href,expected);
      assert.ok(path.resolve(destination).startsWith(dir+path.sep));
      fs.copyFileSync(path.join(release,installer),destination,fs.constants.COPYFILE_EXCL);
      assert.equal(sha512(destination),options.sha512);
      downloads++;
    }
  };
  updater.setFeedURL({provider:'github',owner:updates.owner,repo:updates.repo});
  const result = await updater.checkForUpdates();
  assert.equal(result.isUpdateAvailable,version!==pkg.version);
  assert.equal(result.updateInfo.version,pkg.version);
  if (result.isUpdateAvailable) {
    let downloaded;
    updater.once('update-downloaded',info=>{downloaded=info.version;});
    const files = await updater.downloadUpdate(result.cancellationToken);
    assert.equal(downloads,1);
    assert.equal(downloaded,pkg.version);
    assert.equal(path.basename(files[0]),installer);
  } else assert.equal(downloads,0);
}

async function run(){
  assert.ok(updates.enabled && updates.autoCheckOnStart && !updates.allowPrerelease);
  assert.equal(updates.provider,'github');
  assert.equal(updates.channel,'latest');
  assert.equal(pkg.repository.url,'https://github.com/'+updates.owner+'/'+updates.repo+'.git');
  const config=fs.readFileSync(appUpdateConfigPath,'utf8');
  for(const key of ['owner','repo','provider']) assert.ok(config.includes(key+': '+updates[key]));
  assert.ok(!/^\s*token:/mi.test(config));
  const modulePath = path.join(resources,'native','sproutg.node');
  assert.equal(sha512(modulePath),sha512(path.resolve(__dirname,'../out/native/sproutg.node')));
  assert.equal(require(modulePath).version(),pkg.version);
  const map = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(release,installer+'.blockmap'))));
  assert.equal(map.version,'2');
  const size=map.files.reduce((n,f)=>n+f.sizes.reduce((a,b)=>a+b,0),0);
  assert.equal(size,fs.statSync(path.join(release,installer)).size);
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'sproutg-updater-'));
  try {
    await check('2.4.3',temp);
    await check(pkg.version,temp);
    console.log('Offline GitHub update OK | 2.4.3 -> '+pkg.version+' | local NSIS download verified | no reinstall');
  } finally {
    if (path.dirname(temp)===path.resolve(os.tmpdir()) && path.basename(temp).startsWith('sproutg-updater-')) {
      fs.rmSync(temp,{recursive:true,force:true});
    }
  }
}

run().catch(e=>{ console.error(e);process.exitCode=1; });

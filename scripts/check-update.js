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
const resources = path.join(release,'win-unpacked');

const githubPath = '/'+updates.owner+'/'+updates.repo+'/releases';
const tag = 'v'+pkg.version;
const installer = pkg.productName+'-Setup-'+pkg.version+'.exe';
const expected = new URL(githubPath+'/download/'+tag+'/'+installer,'https://github.com').href;
const sha512 = file=>crypto.createHash('sha512').update(fs.readFileSync(file)).digest('base64');

async function check(version,dir) {
  const app = {version,name:pkg.productName,isPackaged:true,whenReady:async()=>{},
    appUpdateConfigPath:path.join(dir,'app-update.yml'),baseCachePath:dir,userDataPath:dir,onQuit:()=>{}};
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
  const files=fs.readdirSync(resources);
  assert.ok(files.includes('SproutG.exe'));
  assert.ok(files.every(name=>['SproutG.exe','WebView2Loader.dll'].includes(name)),files.join(','));
  const exe=fs.readFileSync(path.join(resources,'SproutG.exe'));
  assert.equal(exe.subarray(0,2).toString(),'MZ');
  assert.ok(exe.includes(Buffer.from("__TAURI_INTERNALS__")) && exe.includes(Buffer.from("src/renderer/app.html")) && exe.includes(Buffer.from("google-webview")) && !exe.includes(Buffer.from("electron.asar")));
  const tauri=require('../src-tauri/tauri.conf.json');
  assert.equal(tauri.identifier,'com.sproutg.desktop');
  assert.equal(pkg.version,tauri.version);
  const map = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(release,installer+'.blockmap'))));
  assert.equal(map.version,'2');
  const size=map.files.reduce((n,f)=>n+f.sizes.reduce((a,b)=>a+b,0),0);
  assert.equal(size,fs.statSync(path.join(release,installer)).size);
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'sproutg-updater-'));
  try {
    // The existing Electron client's config is only an input to this migration test.
    fs.writeFileSync(path.join(temp,'app-update.yml'),['provider: github','owner: '+updates.owner,'repo: '+updates.repo,'updaterCacheDirName: sproutg-desktop-updater'].join('\n'));
    for (const version of ['2.4.3','3.0.0']) {
      const isolated=path.join(temp,version);
      fs.mkdirSync(isolated);
      fs.copyFileSync(path.join(temp,'app-update.yml'),path.join(isolated,'app-update.yml'));
      await check(version,isolated);
    }
    await check(pkg.version,temp);
    console.log('Offline GitHub update OK | Electron 2.4.3 / 3.0.0 -> Tauri '+pkg.version+' | local NSIS download verified | no reinstall');
  } finally {
    if (path.dirname(temp)===path.resolve(os.tmpdir()) && path.basename(temp).startsWith('sproutg-updater-')) {
      fs.rmSync(temp,{recursive:true,force:true});
    }
  }
}

run().catch(e=>{ console.error(e);process.exitCode=1; });
